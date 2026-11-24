mod assets;
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "housing catalog wired to editor UI in M3")
)]
mod catalog;
mod cli;
mod db;
#[cfg(any(debug_assertions, feature = "debug-compare"))]
mod debug_compare;
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "pure editor domain kernel wired to UI and renderer in M2/M3"
    )
)]
mod editor;
mod renderer;
mod scene;
#[cfg(test)]
mod tests;
mod ui;
mod window;

use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result};

use crate::assets::GameAssets;
use crate::cli::{CliArgs, default_camera, parse_args};
use crate::renderer::{GtaoQuality, RenderOptions, Renderer};
use crate::scene::{InteriorOverrides, Scene, TableCustomOptions};

fn main() -> Result<()> {
    let args = parse_args()?;
    let t_start = Instant::now();

    let mut assets = GameAssets::open(&args.game_dir)
        .with_context(|| format!("Opening game assets at {}", args.game_dir.display()))?;
    let t_assets = t_start.elapsed();

    let db_ref: Option<&Path> = if args.table_only {
        None
    } else {
        args.db_path.as_deref().filter(|p| p.exists())
    };
    if !args.table_only
        && db_ref.is_none()
        && let Some(dbp) = &args.db_path
    {
        eprintln!(
            "[mirage-prism] warning: world.db not found at {}, falling back to empty shell",
            dbp.display()
        );
    }

    let mut scene = if args.table_only {
        let custom = TableCustomOptions {
            material_key: args.material_key,
            aquarium_fish: args.aquarium_fish.clone(),
            aquarium_trim: args.aquarium_trim,
            aquarium_water: args.aquarium_water,
            sgb_state: args.sgb_state,
        };
        Scene::build_table_only(&mut assets, args.catalog, args.stain, &custom)?
    } else {
        let overrides = InteriorOverrides {
            window_style: args.window_style,
            window_stain: args.window_stain,
            door_style: args.door_style,
            door_stain: args.door_stain,
        };
        Scene::build_estate(
            &mut assets,
            db_ref,
            args.estate_id,
            args.empty_room,
            args.territory,
            &overrides,
            args.sgb_state,
        )?
    };
    apply_cli_weather(&mut scene, args.weather);
    let t_scene = t_start.elapsed();

    let camera = default_camera(&args);
    let options = build_render_options(&args, &scene);

    println!("[mirage-prism] scene: {}", scene.summary);
    println!(
        "[mirage-prism] env: envb={:?} amb={:?} envmap={:?} weather={} ({} available)",
        scene.env.envb_path,
        scene.env.amb_path,
        scene.env.env_map_path,
        scene.weather_catalog.label(scene.env.active_weather_id),
        scene.weather_catalog.zone_weathers.len(),
    );
    if let Some(general) = scene.env.lvb_environment {
        println!(
            "[mirage-prism] LVB: fixed_ambient={} orbit_latitude={} orbit_power={} orbit_offset={} ssao_mask={}",
            general.fixed_ambient,
            general.orbit.latitude_deg,
            general.orbit.power,
            general.orbit.latitude_offset_deg,
            general.ssao_mask
        );
    }
    let assets_ms = t_assets.as_secs_f64() * 1000.0;
    let scene_ms = (t_scene - t_assets).as_secs_f64() * 1000.0;
    println!(
        "[mirage-prism] load: assets={:.0} ms, scene={:.0} ms | bounds=[{:.1},{:.1},{:.1}]..[{:.1},{:.1},{:.1}]",
        assets_ms,
        scene_ms,
        scene.bounds_min.x,
        scene.bounds_min.y,
        scene.bounds_min.z,
        scene.bounds_max.x,
        scene.bounds_max.y,
        scene.bounds_max.z,
    );

    if let Some(bench_frames) = args.benchmark {
        let frames = bench_frames.max(1);
        let mut renderer = Renderer::new(None, args.width, args.height, &mut assets, &scene)?;
        let total_load_ms = t_start.elapsed().as_secs_f64() * 1000.0;
        print_renderer_stats(&renderer, total_load_ms);

        return run_benchmark(
            &mut renderer,
            &camera,
            options,
            BenchmarkRun {
                frames,
                width: args.width,
                height: args.height,
                profile_passes: args.profile_passes,
                assets_ms,
                scene_ms,
                total_load_ms,
            },
        );
    }

    if let Some(out_png) = &args.screenshot {
        let mut renderer = Renderer::new(None, args.width, args.height, &mut assets, &scene)?;
        let total_load_ms = t_start.elapsed().as_secs_f64() * 1000.0;
        print_renderer_stats(&renderer, total_load_ms);
        if args.profile_passes {
            renderer.enable_pass_profiler()?;
        }

        for fi in 0..args.frames.max(1) {
            renderer.set_synthetic_elapsed(Some(args.anim_time + (fi as f32) / 30.0));
            renderer.render(&camera, options)?;
            // The next synthetic frame must observe this frame's exposure readback.
            renderer
                .finish_gpu()
                .context("GPU screenshot frame completion")?;
            renderer.resolve_profiler_frame()?;
        }
        renderer.set_synthetic_elapsed(None);
        renderer.save_png(out_png)?;
        #[cfg(any(debug_assertions, feature = "debug-compare"))]
        if let Some(adapted) = renderer.captured_adapt_lum(&options) {
            println!("[screenshot] adapt_lum_r={adapted:.7}");
        }
        println!("[screenshot] wrote {}", out_png.display());
        if args.profile_passes {
            renderer
                .load_profile
                .print_report(assets_ms, scene_ms, total_load_ms, None);
            renderer.print_profiler_report();
        }
        return Ok(());
    }

    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    let debug_init = debug_compare::DebugCompareInit {
        ref_image: args.ref_image.clone(),
        sync_ffxiv: args.sync_ffxiv,
        pair_dir: PathBuf::from("captures").join("AB-pair"),
        weather_catalog: scene.weather_catalog.clone(),
    };

    window::run_interactive(
        args.width,
        args.height,
        &mut assets,
        &scene,
        camera,
        options,
        PathBuf::from("captures"),
        #[cfg(any(debug_assertions, feature = "debug-compare"))]
        debug_init,
    )
}

fn build_render_options(args: &CliArgs, scene: &Scene) -> RenderOptions {
    RenderOptions {
        is_indoor: scene.env.is_indoor_housing,
        debug_mode: args.debug_mode,
        light_level: args.light_level.unwrap_or(scene.default_light_level),
        show_furniture: !args.empty_room,
        enable_point_lights: !args.no_point_lights,
        enable_gtao: !args.no_gtao && args.gtao_quality != GtaoQuality::Off,
        gtao_quality: if args.no_gtao {
            GtaoQuality::High
        } else {
            args.gtao_quality
        },
        ssr_quality: args.ssr_quality,
        enable_shadows: !args.no_shadows,
        enable_omni_shadows: !args.no_omni_shadows,
        enable_housing_ssao: scene.default_enable_ssao && !args.no_housing_ssao,
        enable_vfx: !args.no_vfx,
        legacy_vfx_hlsl: args.legacy_vfx_hlsl,
        enable_lightshafts: !args.no_lightshafts,
        enable_light_flicker: args.enable_flicker && !args.no_flicker,
        enable_sgb_anim: !args.no_sgb_anim,
        sgb_anim_speed: 1.0,
        enable_bloom: !args.no_bloom,
        enable_taa: !args.no_taa,
        enable_fxaa: !args.no_fxaa,
        enable_vignette: args.vignette,
        enable_auto_exposure: args.auto_exposure,
        enable_dof: args.dof,
        dof_focus_dist: args.dof_focus,
        dof_aperture: args.dof_aperture,
        enable_motion_blur: args.motion_blur,
        motion_blur_strength: args.motion_blur_strength,
        enable_godrays: args.godrays,
        output_lut_mode: args.output_lut,
        output_lut_strength: args.output_lut_strength,
        max_fps: args.max_fps,
        eorzea_hour: args.eorzea_time,
        weather_id: scene.env.active_weather_id,
        exposure: args.exposure,
        gamma: args.gamma,
        soft_focus: args.soft_focus,
        chromatic_aberration: args.chromatic_aberration,
    }
}

fn apply_cli_weather(scene: &mut Scene, requested: Option<u16>) {
    let Some(req_wid) = requested else {
        return;
    };
    if !scene.weather_catalog.supports(req_wid) {
        let available: Vec<String> = scene
            .weather_catalog
            .zone_weathers
            .iter()
            .map(|w| format!("{}:{}", w.id, w.name))
            .collect();
        eprintln!(
            "[mirage-prism] warning: weather {} not available in territory {} (available: [{}]); keeping {}",
            scene.weather_catalog.label(req_wid),
            scene.territory_id,
            available.join(", "),
            scene.weather_catalog.label(scene.env.active_weather_id),
        );
        return;
    }
    let _ = scene.env.select_weather(req_wid);
}

fn print_renderer_stats(renderer: &Renderer, total_load_ms: f64) {
    let s = &renderer.stats;
    println!(
        "[gpu] load_total={:.0} ms | mdls={} mtrls={} (skipped={}) texs={} ({:.1} MiB) cubemap={} shpks={} (vs={}, ps={}) | batches/draws={} tris={}",
        total_load_ms,
        s.unique_mdls,
        s.unique_mtrls,
        s.skipped_materials,
        s.unique_texs,
        s.total_tex_bytes as f64 / (1024.0 * 1024.0),
        s.has_cubemap,
        s.shpk_count,
        s.vs_count,
        s.ps_count,
        s.draw_calls,
        s.triangles,
    );
}

struct BenchmarkRun {
    frames: u32,
    width: u32,
    height: u32,
    profile_passes: bool,
    assets_ms: f64,
    scene_ms: f64,
    total_load_ms: f64,
}

fn run_benchmark(
    renderer: &mut Renderer,
    camera: &crate::renderer::camera::Camera,
    options: RenderOptions,
    run: BenchmarkRun,
) -> Result<()> {
    let BenchmarkRun {
        frames,
        width,
        height,
        profile_passes,
        assets_ms,
        scene_ms,
        total_load_ms,
    } = run;
    let mut warmup_frame0_ms = 0.0;
    for fi in 0..5 {
        let tw = Instant::now();
        renderer.render(camera, options)?;
        renderer
            .finish_gpu()
            .with_context(|| format!("GPU warmup frame {}", fi + 1))?;
        if fi == 0 {
            warmup_frame0_ms = tw.elapsed().as_secs_f64() * 1000.0;
        }
    }

    if profile_passes {
        renderer.enable_pass_profiler()?;
        renderer.reset_profiler_stats();
    }

    let mut frame_ms = Vec::with_capacity(frames as usize);
    let t_bench = Instant::now();
    let mut transparent_draws = 0;
    for fi in 0..frames {
        let tf = Instant::now();
        renderer.render(camera, options)?;
        renderer
            .finish_gpu()
            .with_context(|| format!("GPU measured frame {}", fi + 1))?;
        frame_ms.push(tf.elapsed().as_secs_f64() * 1000.0);
        renderer.resolve_profiler_frame()?;
        transparent_draws += renderer.transparent_draws();
    }
    let wall_ms = t_bench.elapsed().as_secs_f64() * 1000.0;
    frame_ms.sort_by(|a, b| a.total_cmp(b));
    let mean_ms = frame_ms.iter().sum::<f64>() / frame_ms.len() as f64;
    let p95_idx = ((frame_ms.len() as f64) * 0.95).ceil() as usize;
    let p95_ms = frame_ms[p95_idx.min(frame_ms.len()).saturating_sub(1)];
    let fps = 1000.0 / mean_ms.max(1e-4);

    println!(
        "[benchmark] {}x{}, frames={frames}: mean={mean_ms:.3} ms ({fps:.1} FPS), p95={p95_ms:.3} ms, min={:.3} ms, max={:.3} ms, wall={wall_ms:.1} ms",
        width,
        height,
        frame_ms[0],
        *frame_ms.last().unwrap(),
    );
    println!(
        "[benchmark] synchronized submission-to-completion; forward transparent draws={} over {frames} frames",
        transparent_draws
    );
    if profile_passes {
        renderer.load_profile.print_report(
            assets_ms,
            scene_ms,
            total_load_ms,
            Some(warmup_frame0_ms),
        );
        renderer.print_profiler_report();
    }
    Ok(())
}
