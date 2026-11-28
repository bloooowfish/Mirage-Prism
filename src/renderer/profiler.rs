use std::time::Instant;

use anyhow::{Context, Result};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_QUERY_DATA_TIMESTAMP_DISJOINT, D3D11_QUERY_DESC, D3D11_QUERY_TIMESTAMP,
    D3D11_QUERY_TIMESTAMP_DISJOINT, ID3D11Device, ID3D11DeviceContext, ID3D11Query,
};

use super::gpu_wait::read_query_data;

const MAX_TIMESTAMP_SLOTS: usize = 64;

#[derive(Clone, Copy, Debug, Default)]
pub struct LoadProfile {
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
    pub light_gobos_ms: f64,
    pub vfx_prep_ms: f64,
    pub hiz_scratch_ms: f64,
    pub gpu_init_total_ms: f64,
}

impl LoadProfile {
    pub(super) fn log_initialization(&self, stats: &super::types::RenderStats) {
        tracing::debug!(target: "mirage_prism::renderer::d3d11", operation = "renderer_initialize",
            device_ms = self.gpu_device_ms, shader_ms = self.shaders_hlsl_ms,
            postprocess_ms = self.post_init_ms, vertex_shaders = stats.vs_count,
            pixel_shaders = stats.ps_count, draw_calls = stats.draw_calls,
            "Renderer initialization timings");
    }

    pub fn print_report(
        &self,
        assets_ms: f64,
        scene_ms: f64,
        total_ms: f64,
        warmup_frame0_ms: Option<f64>,
    ) {
        let rows: [(&str, f64); 16] = [
            ("assets (GameAssets::open)", assets_ms),
            ("scene (Scene::build)", scene_ms),
            ("gpu.device_targets", self.gpu_device_ms),
            ("gpu.shaders_hlsl (D3DCompile)", self.shaders_hlsl_ms),
            ("gpu.cache_init", self.gpu_cache_ms),
            ("gpu.native_passes (shpk+PS)", self.native_passes_ms),
            ("gpu.gtao_init", self.gtao_init_ms),
            ("gpu.post_init (D3DCompile+RT)", self.post_init_ms),
            ("gpu.states_systex", self.states_systex_ms),
            ("gpu.cubemap", self.cubemap_ms),
            ("gpu.ssr_init", self.ssr_init_ms),
            ("gpu.caustics_init", self.caustics_init_ms),
            ("gpu.batches (mdl+mtrl+tex)", self.batches_ms),
            ("gpu.light_gobos", self.light_gobos_ms),
            ("gpu.vfx_prep (apricot+avfx)", self.vfx_prep_ms),
            ("gpu.hiz_scratch", self.hiz_scratch_ms),
        ];
        println!(
            "[profile-load] Startup Load Breakdown (total={total_ms:.1} ms, gpu_init={:.1} ms):",
            self.gpu_init_total_ms
        );
        println!("  {:<32} {:>10} {:>8}", "Stage", "Time (ms)", "Share");
        let denom = total_ms.max(1e-6);
        for (name, ms) in rows {
            println!("  {:<32} {:>10.2} {:>7.1}%", name, ms, ms * 100.0 / denom);
        }
        if let Some(f0) = warmup_frame0_ms {
            println!(
                "  {:<32} {:>10.2} {:>8}",
                "frame0_warmup (incl shadow bake)", f0, "-"
            );
        }
    }
}

pub(super) struct LoadTimer {
    start: Instant,
    last: Instant,
    profile: LoadProfile,
}

impl LoadTimer {
    pub(super) fn start() -> Self {
        let now = Instant::now();
        Self {
            start: now,
            last: now,
            profile: LoadProfile::default(),
        }
    }

    pub(super) fn lap(&mut self) -> f64 {
        let now = Instant::now();
        let ms = now.duration_since(self.last).as_secs_f64() * 1000.0;
        self.last = now;
        ms
    }

    pub(super) fn finish(mut self) -> LoadProfile {
        self.profile.gpu_init_total_ms = self.start.elapsed().as_secs_f64() * 1000.0;
        self.profile
    }

    pub(super) fn profile_mut(&mut self) -> &mut LoadProfile {
        &mut self.profile
    }
}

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
    Water,
    Fog,
    Transparent,
    Lightshaft,
    VfxForward,
    PostPreTonemap,
    PostTonemap,
    ToneAdjust,
}

impl ProfilePass {
    pub(super) const COUNT: usize = 24;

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
        Self::Water,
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
            Self::Water => "WaterCaustics+Surf",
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
}

pub(super) struct PassProfiler {
    disjoint: ID3D11Query,
    frame_start: ID3D11Query,
    frame_end: ID3D11Query,
    slots: Vec<(ID3D11Query, ID3D11Query)>,
    frame_open: bool,
    pending_resolve: bool,
    next_slot: usize,
    active_span: Option<ActiveSpan>,
    frame_cpu_start: Option<Instant>,
    frame_cpu_total_ms: f64,
    frame_cpu_ms: [f64; ProfilePass::COUNT],
    frame_records: Vec<(ProfilePass, usize)>,
    gpu_total_samples: Vec<f64>,
    cpu_total_samples: Vec<f64>,
    pass_gpu_samples: [Vec<f64>; ProfilePass::COUNT],
    pass_cpu_samples: [Vec<f64>; ProfilePass::COUNT],
    disjoint_frames: usize,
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
            let start_q = create_query(device, D3D11_QUERY_TIMESTAMP)?;
            let end_q = create_query(device, D3D11_QUERY_TIMESTAMP)?;
            slots.push((start_q, end_q));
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
            frame_cpu_total_ms: 0.0,
            frame_cpu_ms: [0.0; ProfilePass::COUNT],
            frame_records: Vec::with_capacity(MAX_TIMESTAMP_SLOTS),
            gpu_total_samples: Vec::new(),
            cpu_total_samples: Vec::new(),
            pass_gpu_samples: std::array::from_fn(|_| Vec::new()),
            pass_cpu_samples: std::array::from_fn(|_| Vec::new()),
            disjoint_frames: 0,
        })
    }

    pub(super) fn reset_stats(&mut self) {
        self.gpu_total_samples.clear();
        self.cpu_total_samples.clear();
        for v in &mut self.pass_gpu_samples {
            v.clear();
        }
        for v in &mut self.pass_cpu_samples {
            v.clear();
        }
        self.disjoint_frames = 0;
    }

    pub(super) fn begin_frame(&mut self, ctx: &ID3D11DeviceContext) {
        self.frame_records.clear();
        self.frame_cpu_ms.fill(0.0);
        self.next_slot = 0;
        self.active_span = None;
        self.pending_resolve = false;
        self.frame_open = true;
        self.frame_cpu_start = Some(Instant::now());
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
        // SAFETY: `slots[slot].0` is a live TIMESTAMP query created on `ctx`'s device.
        unsafe {
            ctx.End(&self.slots[slot].0);
        }
        self.active_span = Some(ActiveSpan {
            pass,
            slot,
            cpu_start: Instant::now(),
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
        // SAFETY: `slots[span.slot].1` is a live TIMESTAMP query created on `ctx`'s device.
        unsafe {
            ctx.End(&self.slots[span.slot].1);
        }
        let elapsed_ms = span.cpu_start.elapsed().as_secs_f64() * 1000.0;
        self.frame_cpu_ms[span.pass as usize] += elapsed_ms;
        self.frame_records.push((span.pass, span.slot));
    }

    pub(super) fn end_frame(&mut self, ctx: &ID3D11DeviceContext) {
        if !self.frame_open {
            return;
        }
        if let Some(span) = self.active_span.take() {
            // SAFETY: Close any open pass timestamp cleanly before finishing the disjoint scope.
            unsafe {
                ctx.End(&self.slots[span.slot].1);
            }
            self.frame_cpu_ms[span.pass as usize] +=
                span.cpu_start.elapsed().as_secs_f64() * 1000.0;
            self.frame_records.push((span.pass, span.slot));
        }
        self.frame_cpu_total_ms = self
            .frame_cpu_start
            .take()
            .map_or(0.0, |t| t.elapsed().as_secs_f64() * 1000.0);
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
        self.active_span = None;
        self.frame_cpu_start = None;
        // SAFETY: Closing `disjoint` leaves the immediate context without an active query after errors.
        unsafe {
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
        for pass in ProfilePass::ALL {
            self.pass_cpu_samples[pass as usize].push(self.frame_cpu_ms[pass as usize]);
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
        for &(pass, slot) in &self.frame_records {
            let t0: u64 = read_query_data(device, ctx, &self.slots[slot].0)?;
            let t1: u64 = read_query_data(device, ctx, &self.slots[slot].1)?;
            pass_gpu_ms[pass as usize] += ticks_to_ms(t0, t1, freq);
        }

        self.gpu_total_samples
            .push(ticks_to_ms(start_tick, end_tick, freq));
        for pass in ProfilePass::ALL {
            self.pass_gpu_samples[pass as usize].push(pass_gpu_ms[pass as usize]);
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

        println!(
            "[profile-passes] {width}x{height} | gpu_frames={gpu_frames} (disjoint={}) cpu_frames={cpu_frames}",
            self.disjoint_frames
        );
        println!(
            "  {:<22} {:>10} {:>10} {:>7} {:>10} {:>10}",
            "Pass", "GPU mean", "GPU p95", "GPU %", "CPU mean", "CPU p95"
        );
        let mut gpu_sum = 0.0;
        let denom = gpu_mean.max(1e-6);
        for pass in ProfilePass::ALL {
            let idx = pass as usize;
            let (gm, gp) = summarize_samples(&self.pass_gpu_samples[idx]);
            let (cm, cp) = summarize_samples(&self.pass_cpu_samples[idx]);
            gpu_sum += gm;
            if gm < 0.0005 && cm < 0.0005 {
                continue;
            }
            println!(
                "  {:<22} {:>8.3}ms {:>8.3}ms {:>6.1}% {:>8.3}ms {:>8.3}ms",
                pass.label(),
                gm,
                gp,
                gm * 100.0 / denom,
                cm,
                cp,
            );
        }
        let unaccounted = (gpu_mean - gpu_sum).max(0.0);
        println!("  {}", "-".repeat(74));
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
            "  {:<22} {:>8.3}ms {:>8.3}ms {:>6.1}% {:>8.3}ms {:>8.3}ms",
            "Frame Total", gpu_mean, gpu_p95, 100.0, cpu_mean, cpu_p95,
        );
    }
}

fn ticks_to_ms(start: u64, end: u64, frequency: u64) -> f64 {
    if frequency == 0 {
        return 0.0;
    }
    end.saturating_sub(start) as f64 * 1000.0 / frequency as f64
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
}
