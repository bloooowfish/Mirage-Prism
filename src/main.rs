#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "contains Phase 2 exterior and catalog lookup helpers verified by unit tests"
    )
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
        reason = "contains Phase 2 exterior and editor domain helpers verified by unit tests"
    )
)]
mod editor;
mod editor_overlay;
mod game_path;
mod housing_assets;
mod housing_live;
mod housing_scene;
mod i18n;
mod keybinds;
mod launch;
mod logging;
mod screenshot;
mod settings;
#[cfg(test)]
mod tests;
mod ui;
mod window;

// The rendering core lives in the workspace library crates; keep crate::{assets, diag,
// renderer, scene} paths stable for the application modules.
use ffxiv_assets as assets;
use ffxiv_assets::diag;
use ffxiv_renderer as renderer;
use ffxiv_scene as scene;

use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result};

use crate::assets::GameAssets;
use crate::cli::{CliArgs, default_camera, parse_args};
use crate::db::find_estate_full;
use crate::editor::document::{AtmosphereSettings, PresetDocument, PresetId};
use crate::editor::makeplace::PresetInput;
use crate::editor::repo::{PresetRepository, current_unix_seconds, resolve_presets_root};
use crate::editor::scene_adapter::preset_from_full_estate;
use crate::housing_scene::ids::{HouseSize, HousingDistrict};
use crate::housing_scene::{InteriorOverrides, TableCustomOptions};
use crate::launch::{LaunchRenderOverrides, PreviewOverrides};
use crate::renderer::{GtaoQuality, RenderOptions, Renderer, RendererConfig};
use crate::scene::Scene;

fn resolve_headless_game_dir(args: &CliArgs, settings: &settings::AppSettings) -> PathBuf {
    if args.game_dir_explicit || args.game_dir.is_dir() {
        return args.game_dir.clone();
    }
    if let Some(saved) = &settings.game_dir
        && game_path::inspect_game_dir(saved).is_ok()
    {
        return saved.clone();
    }
    args.game_dir.clone()
}

fn main() -> Result<()> {
    let args = parse_args(std::env::args().skip(1))?;
    let mode = if args.benchmark.is_some() {
        "benchmark"
    } else if args.screenshot.is_some() {
        "screenshot"
    } else {
        "interactive"
    };
    let guard = logging::init(mode);
    i18n::init_locales_from_exe_dir();
    let result = logging::operation("run", || run_main(args));
    if let Err(error) = &result {
        guard.record_fatal(error);
    }
    result.map_err(logging::cli_error)
}

fn log_assets_opened(assets: &mut GameAssets, game_dir: &Path) {
    logging::mark_stage("assets_ready");
    if !tracing::enabled!(target: "mirage_prism::assets::sqpack", tracing::Level::INFO) {
        return;
    }
    let languages = assets.available_languages();
    let mut version = String::new();
    let valid_version = std::fs::File::open(game_dir.join("ffxivgame.ver"))
        .and_then(|file| file.take(65).read_to_string(&mut version))
        .is_ok_and(|bytes| bytes < 65)
        && !version.trim().is_empty()
        && version
            .trim()
            .bytes()
            .all(|b| b.is_ascii_digit() || b == b'.');
    tracing::info!(
        target: "mirage_prism::assets::sqpack",
        stage = "assets_ready",
        path = %game_dir.display(),
        game_version = valid_version.then(|| version.trim()),
        languages = (!languages.is_empty())
            .then(|| game_path::format_languages_summary(&languages))
            .as_deref(),
        "Primary game assets opened"
    );
}

fn open_game_assets(dir: &Path) -> Result<GameAssets> {
    let mut assets = logging::operation_path("game_assets_open", dir, || {
        GameAssets::open(dir).with_context(|| format!("Opening game assets at {}", dir.display()))
    })?;
    log_assets_opened(&mut assets, dir);
    Ok(assets)
}

fn run_main(args: CliArgs) -> Result<()> {
    let t_start = Instant::now();

    if args.benchmark.is_some() || args.screenshot.is_some() {
        let startup = settings::load_or_migrate_settings(&preset_root(&args));
        logging::apply_saved_filter(startup.settings.interface.verbose_logging);
        let game_dir = resolve_headless_game_dir(&args, &startup.settings);
        let mut assets = open_game_assets(&game_dir)?;
        let t_assets = t_start.elapsed();
        return run_headless(&args, &mut assets, t_start, t_assets);
    }

    let repo = logging::operation("preset_repository_open", || open_preset_repository(&args))?;
    let mut startup = settings::load_or_migrate_settings(repo.root());
    logging::apply_saved_filter(startup.settings.interface.verbose_logging);
    let game_dir = if args.game_dir_explicit {
        args.game_dir.clone()
    } else if startup.settings.onboarding_completed
        && let Some(saved) = startup.settings.game_dir.as_deref()
        && let Ok(info) = game_path::inspect_game_dir(saved)
    {
        info.game_dir
    } else {
        tracing::info!(target: "mirage_prism::startup", operation = "onboarding", "Entering onboarding");
        match logging::operation("onboarding", || {
            window::onboarding::run_onboarding(&mut startup.settings, repo.root())
        })? {
            Some(dir) => dir,
            None => return Ok(()),
        }
    };

    let assets = open_game_assets(&game_dir)?;
    let t_assets = t_start.elapsed();
    run_interactive_launch(&args, assets, repo, startup, game_dir, t_start, t_assets)
}

fn preset_root(args: &CliArgs) -> PathBuf {
    let env_dir = std::env::var_os("MIRAGE_PRISM_PRESETS_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    resolve_presets_root(
        args.presets_dir.as_deref(),
        env_dir.as_deref(),
        exe_dir.as_deref(),
    )
}

fn open_preset_repository(args: &CliArgs) -> Result<PresetRepository> {
    PresetRepository::open(preset_root(args))
}

fn load_preset_from_spec(
    spec: &str,
    repo: &PresetRepository,
    assets: &GameAssets,
    requested_lang: Option<crate::assets::exd_fast::ExhLang>,
) -> Result<PresetDocument> {
    let path = Path::new(spec);
    let source = if path.is_file() {
        logging::operation_path("preset_read", path, || PresetInput::read(path))?
    } else {
        let id = PresetId::new(spec)
            .with_context(|| format!("Invalid preset ID or missing file '{spec}'"))?;
        let path = repo.resolve_existing_path(&id)?;
        logging::operation_path("preset_read", &path, || PresetInput::read(&path))?
    };
    let catalog = source
        .requires_catalog()
        .then(|| {
            crate::catalog::HousingCatalog::build_from_sqpack(&assets.fast_sqpack(), requested_lang)
        })
        .transpose()?;
    logging::operation("preset_resolve", || source.resolve(catalog.as_ref()))
        .with_context(|| format!("Resolving preset {spec}"))
}

fn resolve_db_path(args: &CliArgs) -> Option<&Path> {
    if args.table_only {
        return None;
    }
    let db_ref = args.db_path.as_deref().filter(|p| p.exists());
    if db_ref.is_none()
        && args.preset.is_none()
        && let Some(dbp) = &args.db_path
    {
        tracing::warn!(target: "mirage_prism::startup", path = %dbp.display(), "World database unavailable; using empty shell");
    }
    db_ref
}

fn load_initial_interactive_preset(
    args: &CliArgs,
    repo: &PresetRepository,
    db_ref: Option<&Path>,
    assets: &GameAssets,
    lang: Option<crate::assets::exd_fast::ExhLang>,
) -> Result<PresetDocument> {
    if let Some(spec) = &args.preset {
        return load_preset_from_spec(spec, repo, assets, lang);
    }
    initial_estate_or_blank(repo, db_ref, args.estate_id, current_unix_seconds())
}

fn initial_estate_or_blank(
    repo: &PresetRepository,
    db_ref: Option<&Path>,
    estate_id: i64,
    now_unix: u64,
) -> Result<PresetDocument> {
    if let Some(db_path) = db_ref {
        if let Some(full) = find_estate_full(db_path, estate_id)? {
            let name = if full.estate_name.trim().is_empty() {
                format!("Estate {}", full.estate.land_ident)
            } else {
                full.estate_name.clone()
            };
            let id = repo.allocate_unique_id(&name);
            return Ok(preset_from_full_estate(&full, id, None, now_unix));
        }
        tracing::warn!(target: "mirage_prism::startup", estate_id, "Estate missing; starting blank preset");
    }
    let id = repo.allocate_unique_id("Untitled Preset");
    Ok(PresetDocument::new_blank(
        id,
        "Untitled Preset".to_owned(),
        HouseSize::Large,
        HousingDistrict::LavenderBeds,
        now_unix,
    ))
}

fn build_table_scene(args: &CliArgs, assets: &mut GameAssets) -> Result<Scene> {
    let custom = TableCustomOptions {
        material_key: args.material_key,
        aquarium_fish: args.aquarium_fish.clone(),
        aquarium_trim: args.aquarium_trim,
        aquarium_water: args.aquarium_water,
        sgb_state: args.sgb_state.unwrap_or_default(),
    };
    crate::housing_scene::build_table_only(assets, args.catalog, args.stain, &custom)
}

fn prepare_headless_scene(
    args: &CliArgs,
    assets: &mut GameAssets,
) -> Result<(Scene, RenderOptions)> {
    let db_ref = resolve_db_path(args);
    let preview = PreviewOverrides::from_cli(args, true);
    let (scene, preset_atmosphere) = if args.table_only {
        (build_table_scene(args, assets)?, None)
    } else if let Some(spec) = &args.preset {
        let repo = open_preset_repository(args)?;
        let doc = load_preset_from_spec(spec, &repo, assets, None)?;
        (
            crate::housing_scene::build_from_input(
                assets,
                &preview.scene_input(&doc, !args.empty_room),
            )?,
            Some(doc.atmosphere),
        )
    } else {
        let overrides = InteriorOverrides {
            window_style: args.window_style,
            window_stain: args.window_stain,
            door_style: args.door_style,
            door_stain: args.door_stain,
        };
        (
            crate::housing_scene::build_estate(
                assets,
                db_ref,
                args.estate_id,
                args.empty_room,
                args.territory,
                &overrides,
                args.sgb_state.unwrap_or_default(),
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
        scene.env.active_weather_id,
        &mut options,
    );

    Ok((scene, options))
}

fn run_headless(
    args: &CliArgs,
    assets: &mut GameAssets,
    t_start: Instant,
    t_assets: std::time::Duration,
) -> Result<()> {
    let (scene, options) =
        logging::operation("scene_build", || prepare_headless_scene(args, assets))?;
    let t_scene = t_start.elapsed();
    let camera = default_camera(args);
    let (assets_ms, scene_ms) = print_scene_summary(&scene, options.weather_id, t_assets, t_scene);

    if let Some(bench_frames) = args.benchmark {
        let frames = bench_frames.max(1);
        let mut renderer = logging::operation("renderer_create", || {
            Renderer::new_with_config(
                None,
                args.width,
                args.height,
                assets,
                &scene,
                RendererConfig {
                    diag: Some(&logging::AppDiagSink),
                    ..Default::default()
                },
            )
        })?;
        let total_load_ms = t_start.elapsed().as_secs_f64() * 1000.0;
        print_renderer_stats(&renderer, total_load_ms);

        return logging::operation("benchmark_frames", || {
            run_benchmark(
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
            )
        });
    }

    if let Some(out_png) = &args.screenshot {
        let mut renderer = logging::operation("renderer_create", || {
            Renderer::new_with_config(
                None,
                args.width,
                args.height,
                assets,
                &scene,
                RendererConfig {
                    diag: Some(&logging::AppDiagSink),
                    ..Default::default()
                },
            )
        })?;
        let total_load_ms = t_start.elapsed().as_secs_f64() * 1000.0;
        print_renderer_stats(&renderer, total_load_ms);
        if args.profile_passes {
            renderer.enable_pass_profiler()?;
        }

        logging::operation("screenshot_frames", || {
            for fi in 0..args.frames.max(1) {
                renderer.set_synthetic_elapsed(Some(args.anim_time + (fi as f32) / 30.0));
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
        if args.profile_passes {
            renderer
                .load_profile
                .print_report(assets_ms, scene_ms, total_load_ms, None);
            renderer.print_profiler_report();
        }
    }
    Ok(())
}

fn prepare_interactive_scene(
    args: &CliArgs,
    assets: &mut GameAssets,
    app_settings: &settings::AppSettings,
    initial_preset: &PresetDocument,
) -> Result<(Scene, RenderOptions, PreviewOverrides)> {
    let preview = PreviewOverrides::from_cli(args, app_settings.graphics.enable_housing_ssao);

    let scene = if args.table_only {
        build_table_scene(args, assets)?
    } else {
        crate::housing_scene::build_from_input(assets, &preview.scene_input(initial_preset, true))?
    };
    let mut options = build_interactive_render_options(args, &scene, app_settings);
    let authored = if args.table_only {
        AtmosphereSettings {
            light_level: scene.default_light_level,
            enable_ssao: scene.default_enable_ssao,
            ..Default::default()
        }
    } else {
        initial_preset.atmosphere
    };
    preview.apply_atmosphere(
        authored,
        &scene.weather_catalog,
        scene.env.active_weather_id,
        &mut options,
    );
    Ok((scene, options, preview))
}

fn run_interactive_launch(
    args: &CliArgs,
    mut assets: GameAssets,
    repo: PresetRepository,
    startup: settings::StartupSettings,
    active_game_dir: PathBuf,
    t_start: Instant,
    t_assets: std::time::Duration,
) -> Result<()> {
    let settings::StartupSettings {
        settings: app_settings,
        migration_pending,
    } = startup;
    let db_ref = resolve_db_path(args);
    let initial_preset = logging::operation("preset_load", || {
        load_initial_interactive_preset(
            args,
            &repo,
            db_ref,
            &assets,
            app_settings.interface.game_language,
        )
    })?;
    let (scene, options, preview) = logging::operation("scene_build", || {
        prepare_interactive_scene(args, &mut assets, &app_settings, &initial_preset)
    })?;
    let t_scene = t_start.elapsed();

    let camera = interactive_camera(args, &app_settings.camera);

    let _ = print_scene_summary(&scene, options.weather_id, t_assets, t_scene);

    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    let debug_init = debug_compare::DebugCompareInit {
        ref_image: args.ref_image.clone(),
        sync_ffxiv: args.sync_ffxiv,
        pair_dir: PathBuf::from("captures").join("AB-pair"),
        weather_catalog: scene.weather_catalog.clone(),
    };

    window::run_interactive(window::InteractiveLaunch {
        width: args.width,
        height: args.height,
        size_explicit: args.size_explicit,
        active_game_dir,
        assets,
        scene,
        repo,
        initial_preset,
        initial_camera: camera,
        initial_options: options,
        preview,
        cli_render: LaunchRenderOverrides::from_cli(args),
        settings: app_settings,
        migration_pending,
        screenshot_dir: PathBuf::from("captures"),
        #[cfg(any(debug_assertions, feature = "debug-compare"))]
        debug_init,
    })
}

fn interactive_camera(
    args: &CliArgs,
    preferences: &settings::CameraSettings,
) -> crate::renderer::camera::Camera {
    let mut camera = default_camera(args);
    camera.move_speed = preferences.move_speed;
    if args.fov_deg.is_none()
        && let Some(hfov) = preferences.hfov_deg
    {
        camera.set_hfov_deg(hfov);
    }
    camera
}

fn build_interactive_render_options(
    args: &CliArgs,
    scene: &Scene,
    app_settings: &settings::AppSettings,
) -> RenderOptions {
    let mut opts = build_render_options(args, scene);
    app_settings.graphics.apply_to_render_options(&mut opts);
    LaunchRenderOverrides::from_cli(args).apply_to_options(&mut opts, scene.default_enable_ssao);
    opts
}

fn print_scene_summary(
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
        eorzea_hour: args.eorzea_time.unwrap_or(12.0),
        weather_id: scene.env.active_weather_id,
        exposure: args.exposure,
        gamma: args.gamma,
        soft_focus: args.soft_focus,
        chromatic_aberration: args.chromatic_aberration,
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
