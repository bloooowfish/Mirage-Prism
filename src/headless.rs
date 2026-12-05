use std::path::PathBuf;
use std::time::Instant;

use anyhow::{Context, Result};

use crate::assets::GameAssets;
use crate::cli::{CliArgs, default_camera};
use crate::editor::document::AtmosphereSettings;
use crate::housing_scene::{InteriorOverrides, TableCustomOptions};
use crate::launch::PreviewOverrides;
use crate::renderer::{
    AtmosphereOptions, GtaoQuality, PostFxOptions, RenderOptions, Renderer, RendererConfig,
    SceneFilterOptions, ShadowOptions,
};
use crate::scene::Scene;
use crate::{
    game_path, load_preset_from_spec, logging, open_preset_repository, renderer, resolve_db_path,
    screenshot, settings,
};

pub(crate) fn resolve_headless_game_dir(
    args: &CliArgs,
    settings: &settings::AppSettings,
) -> PathBuf {
    if args.scene.game_dir_explicit || args.scene.game_dir.is_dir() {
        return args.scene.game_dir.clone();
    }
    if let Some(saved) = &settings.game_dir
        && game_path::inspect_game_dir(saved).is_ok()
    {
        return saved.clone();
    }
    args.scene.game_dir.clone()
}

pub(crate) fn build_table_scene(args: &CliArgs, assets: &mut GameAssets) -> Result<Scene> {
    let custom = TableCustomOptions {
        material_key: args.scene.material_key,
        aquarium_fish: args.scene.aquarium_fish.clone(),
        aquarium_trim: args.scene.aquarium_trim,
        aquarium_water: args.scene.aquarium_water,
        sgb_state: args.scene.sgb_state.unwrap_or_default(),
    };
    crate::housing_scene::build_table_only(assets, args.scene.catalog, args.scene.stain, &custom)
}

pub(crate) fn prepare_headless_scene(
    args: &CliArgs,
    assets: &mut GameAssets,
) -> Result<(Scene, RenderOptions)> {
    let db_ref = resolve_db_path(args);
    let preview = PreviewOverrides::from_cli(args, true);
    let (scene, preset_atmosphere) = if args.scene.table_only {
        (build_table_scene(args, assets)?, None)
    } else if let Some(spec) = &args.scene.preset {
        let repo = open_preset_repository(args)?;
        let doc = load_preset_from_spec(spec, &repo, assets, None)?;
        (
            crate::housing_scene::build_from_input(
                assets,
                &preview.scene_input(&doc, !args.scene.empty_room),
            )?,
            Some(doc.atmosphere),
        )
    } else {
        let overrides = InteriorOverrides {
            window_style: args.scene.window_style,
            window_stain: args.scene.window_stain,
            door_style: args.scene.door_style,
            door_stain: args.scene.door_stain,
        };
        (
            crate::housing_scene::build_estate(
                assets,
                db_ref,
                args.scene.estate_id,
                args.scene.empty_room,
                args.scene.territory,
                &overrides,
                args.scene.sgb_state.unwrap_or_default(),
            )?,
            None,
        )
    };
    let mut options = build_render_options(args, &scene);
    let authored = preset_atmosphere.unwrap_or(AtmosphereSettings {
        light_level: scene.default_light_level,
        enable_ssao: scene.default_enable_ssao,
        ..Default::default()
    });
    preview.apply_atmosphere(
        authored,
        &scene.weather_catalog,
        scene.env.active.weather_id,
        &mut options,
    );

    Ok((scene, options))
}

pub(crate) fn run_headless(
    args: &CliArgs,
    assets: &mut GameAssets,
    (t_start, t_assets): (Instant, std::time::Duration),
    prepared_device: crate::window::DevicePrefetch,
) -> Result<()> {
    let (scene, options) =
        logging::operation("scene_build", || prepare_headless_scene(args, assets))?;
    let t_scene = t_start.elapsed();
    let camera = default_camera(args);
    let (assets_ms, scene_ms) =
        print_scene_summary(&scene, options.atmosphere.weather_id, t_assets, t_scene);
    if args.window.profile_passes {
        scene.build_profile.print_report(scene_ms);
    }
    // Decode materials, shader packages and textures while the device finishes initializing.
    let scene_prefetch = crate::renderer::SceneAssetPrefetch::spawn(assets, &scene);
    let joined = prepared_device.join();

    if let Some(bench_frames) = args.window.benchmark {
        let frames = bench_frames.max(1);
        let mut renderer = logging::operation("renderer_create", || {
            Renderer::new_with_config(
                None,
                args.window.width,
                args.window.height,
                assets,
                &scene,
                RendererConfig {
                    diag: Some(&logging::AppDiagSink),
                    prepared_device: joined.device.as_ref(),
                    scene_prefetch: Some(&scene_prefetch),
                    ..Default::default()
                },
            )
        })?;
        joined.record(&mut renderer.load_profile);
        let total_load_ms = t_start.elapsed().as_secs_f64() * 1000.0;
        print_renderer_stats(&renderer, total_load_ms);

        return logging::operation("benchmark_frames", || {
            run_benchmark(
                &mut renderer,
                &camera,
                options,
                BenchmarkRun {
                    frames,
                    width: args.window.width,
                    height: args.window.height,
                    profile_passes: args.window.profile_passes,
                    assets_ms,
                    scene_ms,
                    total_load_ms,
                },
            )
        });
    }

    if let Some(out_png) = &args.window.screenshot {
        let mut renderer = logging::operation("renderer_create", || {
            Renderer::new_with_config(
                None,
                args.window.width,
                args.window.height,
                assets,
                &scene,
                RendererConfig {
                    diag: Some(&logging::AppDiagSink),
                    prepared_device: joined.device.as_ref(),
                    scene_prefetch: Some(&scene_prefetch),
                    ..Default::default()
                },
            )
        })?;
        joined.record(&mut renderer.load_profile);
        let total_load_ms = t_start.elapsed().as_secs_f64() * 1000.0;
        print_renderer_stats(&renderer, total_load_ms);
        if args.window.profile_passes {
            renderer.enable_pass_profiler()?;
        }

        logging::operation("screenshot_frames", || {
            for fi in 0..args.window.frames.max(1) {
                renderer.set_synthetic_elapsed(Some(args.scene.anim_time + (fi as f32) / 30.0));
                renderer.render(&camera, options)?;
                // The next synthetic frame must observe this frame's exposure readback.
                renderer
                    .finish_gpu()
                    .context("GPU screenshot frame completion")?;
                renderer.resolve_profiler_frame()?;
            }
            Ok(())
        })?;
        renderer.set_synthetic_elapsed(None);
        logging::operation_path("screenshot_write", out_png, || {
            screenshot::save_renderer_png(&renderer, out_png)
        })?;
        #[cfg(any(debug_assertions, feature = "debug-compare"))]
        if let Some(adapted) = renderer.captured_adapt_lum(&options) {
            println!("[screenshot] adapt_lum_r={adapted:.7}");
        }
        println!("[screenshot] wrote {}", out_png.display());
        if args.window.profile_passes {
            renderer
                .load_profile
                .print_report(assets_ms, scene_ms, total_load_ms, None);
            renderer.print_profiler_report();
        }
    }
    Ok(())
}

pub(crate) fn print_scene_summary(
    scene: &Scene,
    effective_weather: u16,
    t_assets: std::time::Duration,
    t_scene: std::time::Duration,
) -> (f64, f64) {
    println!("[mirage-prism] scene: {}", scene.summary);
    println!(
        "[mirage-prism] env: envb={:?} amb={:?} envmap={:?} weather={} ({} available)",
        scene.env.envb_path,
        scene.env.amb_path,
        scene.env.env_map_path,
        scene.weather_catalog.label(effective_weather),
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
    (assets_ms, scene_ms)
}

pub(crate) fn build_render_options(args: &CliArgs, scene: &Scene) -> RenderOptions {
    RenderOptions {
        shadow: ShadowOptions {
            enabled: !args.render.no_shadows,
            omni_enabled: !args.render.no_omni_shadows,
            ..Default::default()
        },
        postfx: PostFxOptions {
            enable_gtao: !args.render.no_gtao && args.render.gtao_quality != GtaoQuality::Off,
            gtao_quality: if args.render.no_gtao {
                GtaoQuality::High
            } else {
                args.render.gtao_quality
            },
            ssr_quality: args.render.ssr_quality,
            enable_housing_ssao: scene.default_enable_ssao && !args.render.no_housing_ssao,
            enable_bloom: !args.render.no_bloom,
            glare_quality: if args.render.no_bloom {
                renderer::GlareQuality::Off
            } else {
                renderer::GlareQuality::High
            },
            enable_taa: !args.render.no_taa,
            enable_fxaa: !args.render.no_fxaa,
            enable_vignette: args.render.vignette,
            enable_auto_exposure: args.render.auto_exposure,
            enable_dof: args.render.dof,
            dof_focus_dist: args.render.dof_focus,
            dof_aperture: args.render.dof_aperture,
            enable_motion_blur: args.render.motion_blur,
            motion_blur_strength: args.render.motion_blur_strength,
            enable_godrays: args.render.godrays,
            output_lut_mode: args.render.output_lut,
            output_lut_strength: args.render.output_lut_strength,
            exposure: args.render.exposure,
            gamma: args.render.gamma,
            soft_focus: args.render.soft_focus,
            chromatic_aberration: args.render.chromatic_aberration,
        },
        atmosphere: AtmosphereOptions {
            is_indoor: scene.env.is_indoor_housing,
            light_level: args.render.light_level.unwrap_or(scene.default_light_level),
            eorzea_hour: args.scene.eorzea_time.unwrap_or(12.0),
            weather_id: scene.env.active.weather_id,
            ..Default::default()
        },
        scene: SceneFilterOptions {
            debug_mode: args.render.debug_mode,
            show_furniture: !args.scene.empty_room,
            enable_point_lights: !args.render.no_point_lights,
            enable_vfx: !args.render.no_vfx,
            legacy_vfx_hlsl: args.render.legacy_vfx_hlsl,
            enable_lightshafts: !args.render.no_lightshafts,
            enable_light_flicker: args.render.enable_flicker && !args.render.no_flicker,
            enable_sgb_anim: !args.scene.no_sgb_anim,
            sgb_anim_speed: 1.0,
            max_fps: args.window.max_fps,
            ..Default::default()
        },
    }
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
    let mut decal_totals = crate::renderer::vfx::decal_budget::DecalFrameStats::default();
    for fi in 0..frames {
        let tf = Instant::now();
        renderer.render(camera, options)?;
        renderer
            .finish_gpu()
            .with_context(|| format!("GPU measured frame {}", fi + 1))?;
        frame_ms.push(tf.elapsed().as_secs_f64() * 1000.0);
        renderer.resolve_profiler_frame()?;
        transparent_draws += renderer.transparent_draws();
        let decals = renderer.decal_stats();
        decal_totals.hdr += decals.hdr;
        decal_totals.gbuffer += decals.gbuffer;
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
    for (name, stats) in [("HDR", decal_totals.hdr), ("GBuffer", decal_totals.gbuffer)] {
        println!(
            "[benchmark] decal {name} over {frames} frames: eligible={}, excluded={}, budget_dropped={}, submitted={}, per_command_cb_maps={}, invalid_transform={}",
            stats.eligible,
            stats.excluded,
            stats.budget_dropped,
            stats.submitted,
            stats.cb_maps,
            stats.invalid_transform
        );
    }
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
