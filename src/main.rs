#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app_paths;
mod cli;
#[cfg(any(debug_assertions, feature = "debug-compare"))]
mod debug_compare;
mod editor_overlay;
mod headless;
mod housing_live;
mod launch;
mod logging;
mod screenshot;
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
use mirage_housing::{
    catalog, db, diagnostics, editor, game_path, housing_assets, housing_scene, i18n, keybinds,
    settings,
};

use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result};

use crate::assets::GameAssets;
use crate::cli::{CliArgs, default_camera, parse_args};
use crate::editor::document::{AtmosphereSettings, PresetDocument, PresetId};
use crate::editor::makeplace::PresetInput;
use crate::editor::repo::{PresetRepository, current_unix_seconds, initial_estate_or_blank};
use crate::launch::{LaunchRenderOverrides, PreviewOverrides};
use crate::renderer::RenderOptions;
use crate::scene::Scene;

#[cfg(not(debug_assertions))]
fn attach_parent_console_if_cli() {
    use windows::Win32::System::Console::{
        ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE,
    };

    if std::env::args_os().len() <= 1 {
        return;
    }
    let has_valid_handle = |kind| {
        // SAFETY: Querying standard output/error handles has no pointer preconditions.
        unsafe { GetStdHandle(kind) }.is_ok_and(|h| !h.is_invalid() && !h.0.is_null())
    };
    if has_valid_handle(STD_OUTPUT_HANDLE) || has_valid_handle(STD_ERROR_HANDLE) {
        return;
    }
    // SAFETY: Attaching to the parent terminal console is safe when neither stdout nor stderr is redirected.
    let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
}

fn main() -> Result<()> {
    #[cfg(not(debug_assertions))]
    attach_parent_console_if_cli();
    let args = parse_args(std::env::args().skip(1))?;
    let mode = if args.window.benchmark.is_some() {
        "benchmark"
    } else if args.window.screenshot.is_some() {
        "screenshot"
    } else {
        "interactive"
    };
    crate::i18n::set_host_ui_lang_id(crate::window::detect_win32_ui_lang_id());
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

/// Reads the UI system/custom font faces (~28 MiB) off the main thread while game assets, the scene,
/// and the renderer initialize; `UiOverlay` then finds the `OnceLock` cache filled. Must run after
/// `set_custom_fonts_dir`.
fn spawn_font_preload() {
    let spawned = std::thread::Builder::new()
        .name("mirage-font-preload".to_owned())
        .spawn(|| {
            let _ = mirage_ui::ui_font_status();
        });
    if spawned.is_err() {
        tracing::debug!(target: "mirage_prism::startup", operation = "font_preload_spawn", "Font preload thread unavailable; fonts load on first use");
    }
}

fn run_main(args: CliArgs) -> Result<()> {
    let t_start = Instant::now();
    let app_paths = app_paths::resolve_app_paths(args.scene.presets_dir.as_deref());
    renderer::shaders::set_shader_cache_dir(app_paths.shader_cache_dir.clone());
    mirage_ui::set_custom_fonts_dir(app_paths.fonts_dir.clone());

    if args.window.benchmark.is_some() || args.window.screenshot.is_some() {
        let startup = settings::load_or_migrate_settings(&app_paths.presets_dir);
        logging::apply_saved_filter(startup.settings.interface.verbose_logging);
        let game_dir = headless::resolve_headless_game_dir(&args, &startup.settings);
        let prepared_device = window::DevicePrefetch::spawn();
        let mut assets = open_game_assets(&game_dir)?;
        let t_assets = t_start.elapsed();
        return headless::run_headless(&args, &mut assets, (t_start, t_assets), prepared_device);
    }
    window::init_process_dpi_awareness();
    spawn_font_preload();

    let repo = logging::operation("preset_repository_open", || {
        PresetRepository::open(app_paths.presets_dir.clone())
    })?;
    let mut startup = settings::load_or_migrate_settings(repo.root());
    logging::apply_saved_filter(startup.settings.interface.verbose_logging);
    let game_dir = if args.scene.game_dir_explicit {
        args.scene.game_dir.clone()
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

    // The device needs no window, so driver initialization overlaps asset and scene loading.
    let prepared_device = window::DevicePrefetch::spawn();
    let assets = open_game_assets(&game_dir)?;
    let t_assets = t_start.elapsed();
    run_interactive_launch(
        &args,
        assets,
        repo,
        startup,
        (game_dir, app_paths.captures_dir, prepared_device),
        (t_start, t_assets),
    )
}

pub(crate) fn open_preset_repository(args: &CliArgs) -> Result<PresetRepository> {
    let app_paths = app_paths::resolve_app_paths(args.scene.presets_dir.as_deref());
    PresetRepository::open(app_paths.presets_dir)
}

pub(crate) fn load_preset_from_spec(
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

pub(crate) fn resolve_db_path(args: &CliArgs) -> Option<&Path> {
    if args.scene.table_only {
        return None;
    }
    let db_ref = args.scene.db_path.as_deref().filter(|p| p.exists());
    if db_ref.is_none()
        && args.scene.preset.is_none()
        && let Some(dbp) = &args.scene.db_path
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
    if let Some(spec) = &args.scene.preset {
        return load_preset_from_spec(spec, repo, assets, lang);
    }
    initial_estate_or_blank(repo, db_ref, args.scene.estate_id, current_unix_seconds())
}

fn prepare_interactive_scene(
    args: &CliArgs,
    assets: &mut GameAssets,
    app_settings: &settings::AppSettings,
    initial_preset: &PresetDocument,
) -> Result<InteractiveScene> {
    let preview = PreviewOverrides::from_cli(args, app_settings.graphics.enable_housing_ssao);

    // Housing Excel tables are loaded once and handed on to the editor runtime.
    let (scene, housing_tables) = if args.scene.table_only {
        (headless::build_table_scene(args, assets)?, None)
    } else {
        let tables = crate::housing_assets::HousingAssetTables::load(assets)?;
        let scene = crate::housing_scene::build_from_input_with_tables(
            assets,
            &tables,
            &preview.scene_input(initial_preset, true),
        )?;
        (scene, Some(tables))
    };
    let mut options = build_interactive_render_options(args, &scene, app_settings);
    let authored = if args.scene.table_only {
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
        scene.env.active.weather_id,
        &mut options,
    );
    Ok(InteractiveScene {
        scene,
        options,
        preview,
        housing_tables,
    })
}

struct InteractiveScene {
    scene: Scene,
    options: RenderOptions,
    preview: PreviewOverrides,
    housing_tables: Option<crate::housing_assets::HousingAssetTables>,
}

fn run_interactive_launch(
    args: &CliArgs,
    mut assets: GameAssets,
    repo: PresetRepository,
    startup: settings::StartupSettings,
    (active_game_dir, captures_dir, prepared_device): (PathBuf, PathBuf, window::DevicePrefetch),
    (t_start, t_assets): (Instant, std::time::Duration),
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
    let InteractiveScene {
        scene,
        options,
        preview,
        housing_tables,
    } = logging::operation("scene_build", || {
        prepare_interactive_scene(args, &mut assets, &app_settings, &initial_preset)
    })?;
    let t_scene = t_start.elapsed();

    let camera = interactive_camera(args, &app_settings.camera);

    let _ = headless::print_scene_summary(&scene, options.atmosphere.weather_id, t_assets, t_scene);

    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    let debug_init = debug_compare::DebugCompareInit {
        ref_image: args.debug_compare.ref_image.clone(),
        sync_ffxiv: args.debug_compare.sync_ffxiv,
        pair_dir: captures_dir.join("AB-pair"),
        weather_catalog: scene.weather_catalog.clone(),
    };

    window::run_interactive(window::InteractiveLaunch {
        width: args.window.width,
        height: args.window.height,
        size_explicit: args.window.size_explicit,
        active_game_dir,
        assets,
        scene,
        housing_tables,
        repo,
        initial_preset,
        initial_camera: camera,
        initial_options: options,
        preview,
        cli_render: LaunchRenderOverrides::from_cli(args),
        settings: app_settings,
        migration_pending,
        screenshot_dir: captures_dir,
        prepared_device,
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
    if args.camera.fov_deg.is_none()
        && let Some(hfov) = preferences.hfov_deg
    {
        camera.set_hfov_deg(hfov);
    }
    camera
}

pub(crate) fn apply_interactive_render_defaults(
    opts: &mut RenderOptions,
    args: &CliArgs,
    app_settings: &settings::AppSettings,
    default_enable_ssao: bool,
) {
    app_settings.graphics.apply_to_render_options(opts);
    opts.scene.max_fps = app_settings.display.sanitized().max_fps;
    LaunchRenderOverrides::from_cli(args).apply_to_options(opts, default_enable_ssao);
}

fn build_interactive_render_options(
    args: &CliArgs,
    scene: &Scene,
    app_settings: &settings::AppSettings,
) -> RenderOptions {
    let mut opts = headless::build_render_options(args, scene);
    apply_interactive_render_defaults(&mut opts, args, app_settings, scene.default_enable_ssao);
    opts
}
