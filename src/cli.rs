use std::path::PathBuf;

use anyhow::{Result, anyhow, bail};
use glam::Vec3;

use crate::renderer::camera::{Camera, HFOV_MAX_DEG, HFOV_MIN_DEG};
use crate::renderer::{GtaoQuality, OutputLutMode, SsrQuality};

pub use crate::game_path::DEFAULT_GAME_DIR;
pub const DEFAULT_DB_PATH: &str = r"E:\FF14\Repos\PrivateTest\Foundation\world.db";

#[derive(Debug)]
pub struct CliArgs {
    pub game_dir: PathBuf,
    pub game_dir_explicit: bool,
    pub db_path: Option<PathBuf>,
    pub presets_dir: Option<PathBuf>,
    pub preset: Option<String>,
    pub estate_id: i64,
    pub territory: Option<u16>,
    pub table_only: bool,
    pub catalog: Option<u16>,
    pub stain: u8,
    pub window_style: Option<u16>,
    pub window_stain: Option<u8>,
    pub door_style: Option<u16>,
    pub door_stain: Option<u8>,
    pub material_key: u16,
    pub aquarium_fish: Vec<u32>,
    pub aquarium_trim: u8,
    pub aquarium_water: u8,
    pub sgb_state: Option<u8>,
    pub no_sgb_anim: bool,
    pub anim_time: f32,
    pub empty_room: bool,
    pub screenshot: Option<PathBuf>,
    pub cam: Option<Vec3>,
    pub look: Option<Vec3>,
    pub fov_deg: Option<f32>,
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    pub ref_image: Option<PathBuf>,
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    pub sync_ffxiv: bool,
    pub width: u32,
    pub height: u32,
    pub size_explicit: bool,
    pub frames: u32,
    pub benchmark: Option<u32>,
    pub profile_passes: bool,
    pub light_level: Option<u8>,
    pub debug_mode: u32,
    pub exposure: f32,
    pub gamma: f32,
    pub gamma_explicit: bool,
    pub soft_focus: f32,
    pub chromatic_aberration: f32,
    pub no_point_lights: bool,
    pub no_gtao: bool,
    pub gtao_quality: GtaoQuality,
    pub gtao_quality_explicit: bool,
    pub ssr_quality: SsrQuality,
    pub ssr_quality_explicit: bool,
    pub no_shadows: bool,
    pub no_omni_shadows: bool,
    pub no_housing_ssao: bool,
    pub no_vfx: bool,
    pub legacy_vfx_hlsl: bool,
    pub no_lightshafts: bool,
    pub enable_flicker: bool,
    pub no_flicker: bool,
    pub no_bloom: bool,
    pub no_taa: bool,
    pub no_fxaa: bool,
    pub vignette: bool,
    pub auto_exposure: bool,
    pub dof: bool,
    pub dof_focus: f32,
    pub dof_aperture: f32,
    pub motion_blur: bool,
    pub motion_blur_strength: f32,
    pub godrays: bool,
    pub output_lut: OutputLutMode,
    pub output_lut_explicit: bool,
    pub output_lut_strength: f32,
    pub output_lut_strength_explicit: bool,
    pub max_fps: u32,
    pub max_fps_explicit: bool,
    pub eorzea_time: Option<f32>,
    pub weather: Option<u16>,
}

fn print_help() {
    println!(
        "\
Mirage Prism — FFXIV 7.58 Standalone Housing Renderer (D3D11 + SqPack + Original DXBC)

USAGE:
  mirage-prism [OPTIONS]

OPTIONS:
  --game <path>          FFXIV game directory containing sqpack/
                         (default: {DEFAULT_GAME_DIR})
  --db <path>            SQLite world.db path (default: {DEFAULT_DB_PATH})
  --presets-dir <path>   Override portable presets directory (default: <exe_dir>/presets)
  --preset <id_or_path>  Open a preset by ID or MakePlace/Mirage JSON path on startup
  --estate <id>          land_ident from housing_estates (default: 34000003)
  --territory <id>       Override TerritoryType ID (e.g. 1251)
  --table-only           Render single furniture item only (no house shell)
  --catalog <id>         HousingFurniture catalog_id for --table-only
  --stain <id>           Stain dye ID (0..255) for --table-only (default: 0)
  --material-key <id>    VaseFlower/custom material key for --table-only
  --aquarium-fish <ids>  Comma-separated AquariumFish IDs (e.g. 2 or 2,5,10)
  --aquarium-trim <id>   Aquarium trim ID (1..6) for --table-only
  --aquarium-water <id>  Aquarium water ID (1=fresh, 2=salt) for --table-only
  --sgb-state <N>        SGB timeline state index (0=default)
  --window-style <id>    Override interior window HousingExterior row ID
  --window-stain <id>    Override interior window stain ID (0..255)
  --door-style <id>      Override interior door HousingExterior row ID
  --door-stain <id>      Override interior door stain ID (0..255)
  --no-sgb-anim          Disable dynamic SGB TMFC/emissive/light animations
  --anim-time <sec>      Starting animation timestamp in seconds for headless captures (default: 0.0)
  --empty-room           Render territory shell + interior fixtures without furniture
  --screenshot <png>     Render offscreen, write PNG, and exit
  --cam <x,y,z>          Initial camera position
  --look <x,y,z>         Initial camera look target
  --fov <deg>            Horizontal FOV at 16:9 in degrees (50..=120, default: FFXIV 0.78 rad ≈ 72.3°)
  --size <WxH>           Window/render resolution (default: 1280x720)
  --frames <N>           Number of warmup frames before screenshot (default: 8)
  --benchmark <N>        Run N offscreen frames with GPU sync and report timings
  --profile-passes       Record per-pass GPU/CPU timings and load breakdown (zero overhead when off)
  --light-level <0..5>   Override estate light_level (0=brightest, 5=dimmest)
  --eorzea-time <0..24>  Set Eorzea time of day in hours (default: 12.0)
  --weather <id>         Override zone weather ID (from LVB/Weather Excel sheet)
  --debug-mode <1..9>    1=Lit, 2=Albedo, 3=Normal, 4=Spec/Rough, 5=LightDiff, 6=Depth, 7=Wire, 8=GTAO, 9=Shadow
  --exposure <f>         Display exposure multiplier (default: 1.0)
  --gamma <f>            ToneAdjust gamma power (0.5..=2.0, default: 1.0)
  --soft-focus <f>       Native SoftFocus blend strength (0.0..=1.0, default: 0.0)
  --chromatic-aberration <f>  Native ChromaticAberration strength (0.0..=1.0, default: 0.0)
  --max-fps <N>          Interactive FPS cap (default: 60, 0=unlimited)
  --gtao-quality <mode>  XeGTAO quality: high (default), medium, or off
  --ssr-quality <mode>   Screen-space reflections: off, low, or high (default)
  --no-point-lights      Disable deferred SGB local lights
  --no-gtao              Disable XeGTAO ambient occlusion compute pass
  --no-shadows           Disable directional shadow map pass
  --no-omni-shadows      Disable static omni/spot local light shadow maps
  --no-housing-ssao      Disable furniture HousingSSAO modulation
  --no-vfx               Disable furniture .avfx particle/ribbon/model emitters
  --legacy-vfx-hlsl      Use legacy hand-written HLSL VFX shader instead of native apricot_*.shpk
  --no-lightshafts       Disable window sunbeam lightshaft meshes
  --enable-flicker       Enable optional flame/candle point light flicker (off by default)
  --no-flicker           Disable flame/candle point light flicker modulation (default)
  --no-bloom             Disable bloom glare pass
  --no-taa               Disable Halton jitter + GtaoTAA + full-frame TAA
  --no-fxaa              Disable FXAA antialiasing pass
  --vignette             Enable native Vignetting post-processing pass
  --auto-exposure        Enable native MeasureLum + AdaptLum eye adaptation (default: on)
  --no-auto-exposure     Disable native eye adaptation (use fixed exposure)
  --dof                  Enable native DepthOfField pipeline (default: off)
  --dof-focus <m>        DoF focal plane distance in meters (default: 5.0)
  --dof-aperture <f>     DoF lens aperture f-stop (1.0..=16.0, default: 2.8)
  --motion-blur          Enable native CameraMotionBlur pass (default: off)
  --motion-blur-strength <f>  CameraMotionBlur blend strength (0.0..=2.0, default: 0.5)
  --godrays              Enable native RadialBlur/Halo/GodraysMerge pass (default: off)
  --output-lut <mode>    ToneAdjust 3D LUT: off (default), d (deuteranopia), p (protanopia), t (tritanopia)
  --output-lut-strength <f>  ToneAdjust 3D LUT blend strength (0.0..=1.0, default: 1.0)
  -h, --help             Show this help
"
    );
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    println!(
        "\
[DEBUG-ONLY A/B COMPARE]:
  --ref-image <png>      Load reference PNG overlay for A/B comparison
  --sync-ffxiv           Enable read-only live FFXIV 7.58 camera synchronization
"
    );
}

fn parse_vec3(s: &str) -> Result<Vec3> {
    let parts: Vec<&str> = s.split(',').collect();
    if parts.len() != 3 {
        bail!("Expected x,y,z vector, got: {s}");
    }
    Ok(Vec3::new(
        parts[0].trim().parse()?,
        parts[1].trim().parse()?,
        parts[2].trim().parse()?,
    ))
}

fn parse_size(s: &str) -> Result<(u32, u32)> {
    let parts: Vec<&str> = s.split(['x', 'X']).collect();
    if parts.len() != 2 {
        bail!("Expected WxH size, got: {s}");
    }
    let w: u32 = parts[0].trim().parse()?;
    let h: u32 = parts[1].trim().parse()?;
    if w < 64 || h < 64 || w > 7680 || h > 4320 {
        bail!("Invalid viewport dimensions: {w}x{h}");
    }
    Ok((w, h))
}

#[expect(
    clippy::too_many_lines,
    reason = "remediation: keep the existing flag parsing and defaults together until the CLI parser is separated"
)]
pub fn parse_args(mut it: impl Iterator<Item = String>) -> Result<CliArgs> {
    let mut args = CliArgs {
        game_dir: PathBuf::from(DEFAULT_GAME_DIR),
        game_dir_explicit: false,
        db_path: Some(PathBuf::from(DEFAULT_DB_PATH)),
        presets_dir: None,
        preset: None,
        estate_id: 34_000_003,
        territory: None,
        table_only: false,
        catalog: None,
        stain: 0,
        window_style: None,
        window_stain: None,
        door_style: None,
        door_stain: None,
        material_key: 0,
        aquarium_fish: Vec::new(),
        aquarium_trim: 0,
        aquarium_water: 0,
        sgb_state: None,
        no_sgb_anim: false,
        anim_time: 0.0,
        empty_room: false,
        screenshot: None,
        cam: None,
        look: None,
        fov_deg: None,
        #[cfg(any(debug_assertions, feature = "debug-compare"))]
        ref_image: None,
        #[cfg(any(debug_assertions, feature = "debug-compare"))]
        sync_ffxiv: false,
        width: 1280,
        height: 720,
        size_explicit: false,
        frames: 8,
        benchmark: None,
        profile_passes: false,
        light_level: None,
        debug_mode: 1,
        exposure: 1.0,
        gamma: 1.0,
        gamma_explicit: false,
        soft_focus: 0.0,
        chromatic_aberration: 0.0,
        no_point_lights: false,
        no_gtao: false,
        gtao_quality: GtaoQuality::High,
        gtao_quality_explicit: false,
        ssr_quality: SsrQuality::High,
        ssr_quality_explicit: false,
        no_shadows: false,
        no_omni_shadows: false,
        no_housing_ssao: false,
        no_vfx: false,
        legacy_vfx_hlsl: false,
        no_lightshafts: false,
        enable_flicker: false,
        no_flicker: false,
        no_bloom: false,
        no_taa: false,
        no_fxaa: false,
        vignette: false,
        auto_exposure: true,
        dof: false,
        dof_focus: 5.0,
        dof_aperture: 2.8,
        motion_blur: false,
        motion_blur_strength: 0.5,
        godrays: false,
        output_lut: OutputLutMode::Off,
        output_lut_explicit: false,
        output_lut_strength: 1.0,
        output_lut_strength_explicit: false,
        max_fps: 60,
        max_fps_explicit: false,
        eorzea_time: None,
        weather: None,
    };

    while let Some(flag) = it.next() {
        let next = |f: &str, it: &mut dyn Iterator<Item = String>| -> Result<String> {
            it.next().ok_or_else(|| anyhow!("Missing value for {f}"))
        };
        match flag.as_str() {
            "-h" | "--help" => {
                print_help();
                std::process::exit(0);
            }
            "--game" => {
                args.game_dir = PathBuf::from(next("--game", &mut it)?);
                args.game_dir_explicit = true;
            }
            "--db" => {
                let val = next("--db", &mut it)?;
                args.db_path = if val.eq_ignore_ascii_case("none") {
                    None
                } else {
                    Some(PathBuf::from(val))
                };
            }
            "--presets-dir" => {
                args.presets_dir = Some(PathBuf::from(next("--presets-dir", &mut it)?));
            }
            "--preset" => args.preset = Some(next("--preset", &mut it)?),
            "--estate" => args.estate_id = next("--estate", &mut it)?.parse()?,
            "--territory" => args.territory = Some(next("--territory", &mut it)?.parse()?),
            "--table-only" => args.table_only = true,
            "--catalog" => args.catalog = Some(next("--catalog", &mut it)?.parse()?),
            "--stain" => args.stain = next("--stain", &mut it)?.parse()?,
            "--window-style" => args.window_style = Some(next("--window-style", &mut it)?.parse()?),
            "--window-stain" => args.window_stain = Some(next("--window-stain", &mut it)?.parse()?),
            "--door-style" => args.door_style = Some(next("--door-style", &mut it)?.parse()?),
            "--door-stain" => args.door_stain = Some(next("--door-stain", &mut it)?.parse()?),
            "--material-key" => args.material_key = next("--material-key", &mut it)?.parse()?,
            "--aquarium-fish" => {
                let raw = next("--aquarium-fish", &mut it)?;
                let mut ids = Vec::new();
                for part in raw.split(',') {
                    let s = part.trim();
                    if !s.is_empty() {
                        ids.push(s.parse()?);
                    }
                }
                args.aquarium_fish = ids;
            }
            "--aquarium-trim" => args.aquarium_trim = next("--aquarium-trim", &mut it)?.parse()?,
            "--aquarium-water" => {
                args.aquarium_water = next("--aquarium-water", &mut it)?.parse()?
            }
            "--sgb-state" => args.sgb_state = Some(next("--sgb-state", &mut it)?.parse()?),
            "--no-sgb-anim" => args.no_sgb_anim = true,
            "--anim-time" => {
                let t: f32 = next("--anim-time", &mut it)?.parse()?;
                if !t.is_finite() || t < 0.0 {
                    bail!("Invalid --anim-time value: {t} (expected finite >= 0.0)");
                }
                args.anim_time = t;
            }
            "--empty-room" => args.empty_room = true,
            "--screenshot" => args.screenshot = Some(PathBuf::from(next("--screenshot", &mut it)?)),
            "--cam" => args.cam = Some(parse_vec3(&next("--cam", &mut it)?)?),
            "--look" => args.look = Some(parse_vec3(&next("--look", &mut it)?)?),
            "--fov" => {
                let f: f32 = next("--fov", &mut it)?.parse()?;
                args.fov_deg = Some(f.clamp(HFOV_MIN_DEG, HFOV_MAX_DEG));
            }
            #[cfg(any(debug_assertions, feature = "debug-compare"))]
            "--ref-image" => args.ref_image = Some(PathBuf::from(next("--ref-image", &mut it)?)),
            #[cfg(any(debug_assertions, feature = "debug-compare"))]
            "--sync-ffxiv" => args.sync_ffxiv = true,
            "--size" => {
                let (w, h) = parse_size(&next("--size", &mut it)?)?;
                args.width = w;
                args.height = h;
                args.size_explicit = true;
            }
            "--frames" => args.frames = next("--frames", &mut it)?.parse()?,
            "--benchmark" => args.benchmark = Some(next("--benchmark", &mut it)?.parse()?),
            "--profile-passes" => args.profile_passes = true,
            "--light-level" => {
                let ll: u8 = next("--light-level", &mut it)?.parse()?;
                args.light_level = Some(ll.min(5));
            }
            "--eorzea-time" => {
                let et: f32 = next("--eorzea-time", &mut it)?.parse()?;
                args.eorzea_time = Some(et.rem_euclid(24.0));
            }
            "--weather" => args.weather = Some(next("--weather", &mut it)?.parse()?),
            "--debug-mode" => {
                let m: u32 = next("--debug-mode", &mut it)?.parse()?;
                args.debug_mode = m.clamp(1, 9);
            }
            "--exposure" => args.exposure = next("--exposure", &mut it)?.parse()?,
            "--gamma" => {
                let g: f32 = next("--gamma", &mut it)?.parse()?;
                args.gamma = g.clamp(0.5, 2.0);
                args.gamma_explicit = true;
            }
            "--soft-focus" => {
                let sf: f32 = next("--soft-focus", &mut it)?.parse()?;
                args.soft_focus = sf.clamp(0.0, 1.0);
            }
            "--chromatic-aberration" => {
                let ca: f32 = next("--chromatic-aberration", &mut it)?.parse()?;
                args.chromatic_aberration = ca.clamp(0.0, 1.0);
            }
            "--no-point-lights" => args.no_point_lights = true,
            "--no-gtao" => args.no_gtao = true,
            "--gtao-quality" => {
                let q = next("--gtao-quality", &mut it)?;
                if q.eq_ignore_ascii_case("high") {
                    args.gtao_quality = GtaoQuality::High;
                } else if q.eq_ignore_ascii_case("medium") {
                    args.gtao_quality = GtaoQuality::Medium;
                } else if q.eq_ignore_ascii_case("off") {
                    args.gtao_quality = GtaoQuality::Off;
                    args.no_gtao = true;
                } else {
                    bail!("Invalid --gtao-quality value: {q} (expected high|medium|off)");
                }
                args.gtao_quality_explicit = true;
            }
            "--ssr-quality" => {
                let q = next("--ssr-quality", &mut it)?;
                if q.eq_ignore_ascii_case("high") {
                    args.ssr_quality = SsrQuality::High;
                } else if q.eq_ignore_ascii_case("low") {
                    args.ssr_quality = SsrQuality::Low;
                } else if q.eq_ignore_ascii_case("off") {
                    args.ssr_quality = SsrQuality::Off;
                } else {
                    bail!("Invalid --ssr-quality value: {q} (expected off|low|high)");
                }
                args.ssr_quality_explicit = true;
            }
            "--max-fps" => {
                args.max_fps = next("--max-fps", &mut it)?.parse()?;
                args.max_fps_explicit = true;
            }
            "--no-shadows" => args.no_shadows = true,
            "--no-omni-shadows" => args.no_omni_shadows = true,
            "--no-housing-ssao" => args.no_housing_ssao = true,
            "--no-vfx" => args.no_vfx = true,
            "--legacy-vfx-hlsl" => args.legacy_vfx_hlsl = true,
            "--no-lightshafts" => args.no_lightshafts = true,
            "--enable-flicker" => args.enable_flicker = true,
            "--no-flicker" => args.no_flicker = true,
            "--no-bloom" => args.no_bloom = true,
            "--no-taa" => args.no_taa = true,
            "--no-fxaa" => args.no_fxaa = true,
            "--vignette" => args.vignette = true,
            "--auto-exposure" => args.auto_exposure = true,
            "--no-auto-exposure" => args.auto_exposure = false,
            "--dof" => args.dof = true,
            "--dof-focus" => {
                let d: f32 = next("--dof-focus", &mut it)?.parse()?;
                args.dof_focus = d.clamp(0.2, 200.0);
            }
            "--dof-aperture" => {
                let f: f32 = next("--dof-aperture", &mut it)?.parse()?;
                args.dof_aperture = f.clamp(1.0, 16.0);
            }
            "--motion-blur" => args.motion_blur = true,
            "--motion-blur-strength" => {
                let s: f32 = next("--motion-blur-strength", &mut it)?.parse()?;
                args.motion_blur_strength = s.clamp(0.0, 2.0);
            }
            "--godrays" => args.godrays = true,
            "--output-lut" => {
                let m = next("--output-lut", &mut it)?;
                args.output_lut = if m.eq_ignore_ascii_case("off") {
                    OutputLutMode::Off
                } else if m.eq_ignore_ascii_case("d") || m.eq_ignore_ascii_case("deuteranopia") {
                    OutputLutMode::Deuteranopia
                } else if m.eq_ignore_ascii_case("p") || m.eq_ignore_ascii_case("protanopia") {
                    OutputLutMode::Protanopia
                } else if m.eq_ignore_ascii_case("t") || m.eq_ignore_ascii_case("tritanopia") {
                    OutputLutMode::Tritanopia
                } else {
                    bail!("Invalid --output-lut value: {m} (expected off|d|p|t)");
                };
                args.output_lut_explicit = true;
            }
            "--output-lut-strength" => {
                let s: f32 = next("--output-lut-strength", &mut it)?.parse()?;
                args.output_lut_strength = s.clamp(0.0, 1.0);
                args.output_lut_strength_explicit = true;
            }
            other => bail!("Unknown CLI flag: {other}"),
        }
    }
    Ok(args)
}

pub fn default_camera(args: &CliArgs) -> Camera {
    let mut cam = if args.table_only {
        let pos = args.cam.unwrap_or(Vec3::new(1.2, 1.1, 1.2));
        let look = args.look.unwrap_or(Vec3::new(0.0, 0.4, 0.0));
        Camera::look_at(pos, look)
    } else {
        let pos = args.cam.unwrap_or(Vec3::new(0.0, 3.2, 10.5));
        let look = args.look.unwrap_or(Vec3::new(0.0, 2.5, -6.0));
        Camera::look_at(pos, look)
    };
    if let Some(hfov) = args.fov_deg {
        cam.set_hfov_deg(hfov);
    }
    cam
}
